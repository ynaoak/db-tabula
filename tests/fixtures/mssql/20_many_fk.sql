CREATE TABLE orders (
    id INT IDENTITY(1,1) NOT NULL,
    customer_id INT NOT NULL,
    shipping_address_id INT,
    billing_address_id INT,
    status NVARCHAR(20) NOT NULL DEFAULT 'pending',
    total DECIMAL(18, 2) NOT NULL DEFAULT 0,
    CONSTRAINT pk_orders PRIMARY KEY (id),
    CONSTRAINT fk_ord_customer FOREIGN KEY (customer_id) REFERENCES customers(id),
    CONSTRAINT fk_ord_ship_addr FOREIGN KEY (shipping_address_id) REFERENCES addresses(id),
    CONSTRAINT fk_ord_bill_addr FOREIGN KEY (billing_address_id) REFERENCES addresses(id)
);
